# A request of a run for work has a trace entry ahead of it
Area: Kernel verbs

Issue 808 adds to specification 189. A tool call, each later submit of it, a question to a person, each read of a source and
each request of a gathering have an entry. `asked` of the kernel's module `entries` builds it: `cause` is the task's first
entry, `outcome` is absent, and it holds no text. Its id follows, by file 205's framing, from its kind, its task and an id.

| Kind | `run` | `inputs` | Payload | The id |
|---|---|---|---|---|
| `tool`, `question` | the host's run of the task | the wait | the hash that the call's note holds as its body | the call's correlation id |
| `tool-again` | the host's run of the task | the wait | the command's hash | a new one for each submit |
| `source-read` | the caller's | the connection | no bytes | a new one for each read |
| `retrieval-bind`, `retrieval-find`, `retrieval-read` | the caller's | none | no bytes | the request's own |

- **A first call.** `run_tool` and `ask_person` put the entry in the one fenced commit of the task, the wait and the note.
- **A later submit.** `serve_call` stores the entry in a commit that checks the wait, the task and each scope of its chain at the
  versions it judged, with the fence under a lease. A row that moved ends the repeat with no error. The limit's clock reading
  and the second check of file 288 stand behind that commit, directly ahead of the submit.
- **A source's read.** `read_connector` takes the run. It stores the entry, fenced, behind the host's admission, and then judges
  the lease and the admission again. Each window that a question asks goes through it.
- **A gathering.** Each Bind, Find and Read has its entry. The refresh of a Read is a Read with an id of its own. The fenced commit
  checks each scope of the identity that was judged. Behind it the lease, the task's scope and the switch are judged again,
  and for a Find also the candidates' versions and the deadline. A moved row answers `Contended`.
- **A commit that is refused or whose outcome is unknown** sends nothing. A source's read and a gathering return the error.

These statements end as far as they deny such an entry; the rest of each stands. File 81 on the two verbs: "The verb writes no
trace entry". File 81 on a verb's puts: the kinds of `run_tool` and `ask_person` gain `TraceEntry`. File 190: "empty `inputs`".
File 205 on the ids: "The roles are a closed set of five", and "For these entries that blob is the blob of no bytes", since a
call's blob is its command or its text. File 205 on the verbs: W13, since the three later kinds have a commit of their own.
File 288: a repeat costs one clock reading, one draw and one commit more. File 404 on the gap: "A `Whole` result and an error
write no entry". File 449: step 5 follows the entry and a second pass of steps 1 to 4. File 450: "One trace entry for each
question" counts the statement alone. File 492: each submit of a serve has its entry.

Limits.
- An entry says that its request was allowed to leave, and not that it left or how it ended. A kill or a check that fails behind
  the commit leaves an entry with no request. It touches no promise.
- A job that stays lost leaves one entry for each walk, each wake of its task and each service of its kept wait. Walks start at
  the earliest 30 s apart, so they leave about 120 an hour for each worker. The call's deadline ends it. It touches no promise.
- A tool call takes one place more of its commit: with #774 its chain can hold 58 scopes in the place of 59. A later submit
  takes a chain of 60 scopes and a gathering one of 62, and `bind` makes no task of a longer one than 60. They touch no promise.
- Effects and the host's decisions have no entry of their own yet, and a task that no verb made has no first entry to cite. For
  them this does not keep "each call, decision, effect, receipt and error has a trace entry". Two further tickets hold the first.
- A run's reads and the provisioning of a sandbox write none: they take in, or are the host's own step. It touches no promise.
