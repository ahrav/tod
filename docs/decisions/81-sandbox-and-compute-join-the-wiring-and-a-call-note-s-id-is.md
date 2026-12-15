# `Sandbox` and `Compute` join the wiring, and a call note's id is derived
Area: Ports

This entry adds to "Six ports are called at M0 and thirteen are provisional" and "The wiring is three types":
`run_tool` is the first verb that calls `Sandbox` and `Compute`, so both join the wiring. `Ports` gains
`sandbox: Arc<dyn Sandbox>` and `compute: Arc<dyn Compute>`, and ticket 80's `model_access` stands beside them:
nine fields in all. `InMemoryPorts::new(seed)` builds one `InMemoryCompute` and one `InMemorySandbox` over it,
`worker()` shares both across the family, as it shares the blob store and the destination, and `sandbox()` and
`compute()` give the concrete adapters with their controls. The binary's `main`, the burst and recovery drivers
of the package `tod` and every `Ports` value a test builds take these in-memory adapters: no command of the
binary starts a run, and neither driver calls the new verbs. The two port files' headers now say that `Ports`
holds them. The simulation rig's slot ports pass both through unwrapped, since no role of the rig calls the new
verbs. This narrows "The rig interposes at the six called ports"
(`docs/decisions/25-the-rig-interposes-at-the-six-called-ports.md`): its wrappers stand at the six called ports,
and the `sandbox` and `compute` fields of a slot are the bare in-memory adapters, whose calls take no engine
grant, no fault and no after mark. A later role of the rig that calls the new verbs adds their wrappers and a
new entry.

**A call note's id.** `tod_core::verbs::call_note_id(kind, correlation, created_at)` gives the id of the note
that cites a call's wait: `NoteId::mint(created_at, draw)`, where the draw is the first 16 bytes, as a big-endian
number, of the BLAKE3 digest in the framing of an alert id: the version byte 1, then two fields, each as its
length in 8 little-endian bytes and its bytes. Field 1 is the call's code, 16 for a tool call and 17 for a
question, codes that stand apart from the alert kinds' 1 to 4 with ticket 79's `Budget`. Field 2 is the wait's
record kind code, 4, and then the correlation id's 16 bytes. Nothing of the input or the text enters the id, so the
id is a function of the wait alone; `jobs` and `job_log` find a wait's note through it. The alert module writes its
framing inline, so this function writes the same framing. For the wait whose correlation id has the bytes
`018bcfe568000102030405060708090a`, created at 1,700,000,000,000 ms, the tool-call note's id is
`018bcfe5680074b861a79a327925de0e` and the question note's `018bcfe56800657fe6e33085ec784fe1`; a unit test pins
both. A call note cites its wait alone, names no subject, holds the hash of the input or the text as `body` and
takes the wait's scope, compartment and creation time. Like an alert note it cannot be rebuilt from what it
cites, since the wait holds no hash of the input or the text. The bytes after an input's byte 0 are the sandbox
adapter's and need not be UTF-8; a question's text is UTF-8.

**A note's kind is told by its id.** This replaces the sentence of "Raise alerts records each onset of stale intake
and old work" (`docs/decisions/70-raise-alerts-records-each-onset-of-stale-intake-and-old-work.md`) that tells an
alert note from any other note by its body's hash: a question note's body is the hash of a run-chosen text, which
can equal an alert kind's text. A note found at `Alert::id` of a known kind, subject and onset, with a pause's
expected scope version or a budget alert's observed scope version, is that alert's note, and a note found at
`call_note_id` of a wait is that call's note; an arbitrary note id decodes to no kind.

**Two working figures.** `SANDBOX_TERM_MS` is 3,600,000 (one hour), the limit a provisioned instance takes and so
the deadline of a tool wait, and `QUESTION_TERM_MS` is 86,400,000 (one day), a question wait's deadline past its
creation. Both stand in `tod_core::verbs` as parameters with no measurement behind them, as the specification's
C10 names them; the first real runs replace them.
