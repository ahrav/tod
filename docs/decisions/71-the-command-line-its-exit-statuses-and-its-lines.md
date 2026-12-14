# The command line, its exit statuses and its lines
Area: Operator commands

The binary takes `tod status <root>`, `tod pause <root>`, `tod resume <root>` and `tod cancel <root> <task id>`,
parsed by hand in `cli::parse`, which parses the id once. The command word and the id are UTF-8, and the root is any
path, the directory that `stores::open` takes.

Exit 0: the command ran, whatever states it printed. Exit 1: the stores did not open, the task is absent or `Done`, a
verb failed, or a write to standard output failed, with one line on standard error that names the command and a fixed
reason, with the id's text where `cancel` fails at its task (an absent or `Done` task, a failed walk, the read
after it); the line holds no path, payload byte or engine text. Exit 2: usage, with
nothing on standard output and the usage line on standard error: no argument, an unknown word, a missing root, an
extra argument, an id where none is taken, `cancel` with no id, a malformed id, and a word or an id outside UTF-8.

Output is one record a line, in field order:

```text
status at_ms=.. paused=yes|no paused_at_ms=.. sources=N
source=.. state=.. position=.. pending=.. oldest_pending_age_ms=.. last_good_check_age_ms=.. last_failure_age_ms=.. last_failure_kind=..
alert kind=stale|pending|pause subject=.. onset_ms=.. recorded=yes|no
task id=.. state=..
```

An absent value prints as `-`. A time is the store's milliseconds, and an age is the header's time less the stored
time in milliseconds, saturating at zero. A failure's kind is `unavailable`, `refused` or `outcome_unknown`. An
alert's kind is `stale` for `StaleIntake`, `pending` for `OldWork` and `pause` for `Pause`, and its subject is the
source's name or `store`. A task's state is its variant's name in lower case. In a source's name and an alert's
subject, each byte outside `0x21` to `0x7e`, and the backslash, prints as `\xNN` with lower-case digits, so a name
cannot break a line or a field.

`pause` and `resume` print the header with `sources=-`, since they list no source. `pause`, `resume` and `status`
read the store's scope row through the kernel's one loader, `Kernel::store_scope_row`, which `bind` and the dispatch
mark also read it by. A row at the store's scope key whose fields other than `created_at` and `paused_at` differ
from `Scope::store`'s, as a parent, another `scope` field, compartment, authority or budget does, answers
`Unavailable`, as a record of another kind there does: `pause` and `resume` end with exit 1 and the reason of an
unavailable store, `status` with the reason of a failed status read, and none of the three writes a record, a note or
an alert's text. The kernel honours no pause on such a row, so a resume that refuses it still lifts every pause the
kernel honours. Otherwise `pause` puts the alert's text into the blob store in the compartment of the store's scope,
which is the store's own, and makes one commit: the
store's scope with `paused_at` at the store's time, under `Absent` or the version read, and the pause's alert note,
built by the core's builder with that expected version (0 where the record is absent), under `Absent`. A paused store
prints the stored time and writes nothing, and a commit that loses to another writer of the store's scope reads again;
a note that already stands at the alert's id ends the command with exit 1. `resume` commits the record with no pause
time and every other field as stored under the version read. Each attempt of both reads the store's scope before the
store's time, so a pause time is no earlier than a pause the read saw. `resume` on a store that is not paused, or
never was, writes nothing and exits 0. `cancel <task>` calls `cancel_task`, then reads the task and prints its
line; an absent and a `Done` task leave standard output empty and the store unchanged, and an already `Cancelled`
task exits 0. A commit whose outcome the store leaves unknown ends `pause` or `resume` with exit 1, no second read and its own
reason, which names `tod status` as the way to see the pause; a cancel walk that stops on an unavailable store
or on contention says that it may stand in part; a second `tod pause` prints the stored time while a pause stands, whichever writer made it, and records a new pause
and note after a resume. Each of `pause` and `resume` makes at most 8 attempts, and losing every one to another
writer of the store's scope ends it with exit 1 and no record committed, though a pause's alert text can stand in
the blob store; a store time past the range of an id ends a new pause with exit 1 and nothing written. A new pause
of a store scope that stands at one of the two largest versions ends with exit 1, its own reason and nothing written,
before any text or record is put: its put would leave the resume that lifts it no store version. A pause takes two
versions, its own and its resume's, counted against the largest version as the ledger counts the three of a send, so
a pause the command commits always leaves its resume a version.
