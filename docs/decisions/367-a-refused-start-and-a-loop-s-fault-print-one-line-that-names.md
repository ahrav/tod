# A refused start and a loop's fault print one line that names the entry and what was found
Area: Service

A refusal is an expression of the service that ends a start: one that answers a `Reason` to `wire::wire`,
one that makes `wire::wire` answer `None`, or one that makes `tod::serve::entry` answer 1. Each refusal, and a
loop that ends on a store's fault, prints one line on standard error:

    tod serve: <word>: <entry>: <found>

`<word>` is the word of the reason that the health file takes for the refusal, or `root` for the four places
ahead of the first health file and for the two ends of the entry that write or watch `var/tod` and standard
output. `<entry>` is a path as `Path::display` prints it, or a fixed name such as `the process's mask`.
`<found>` is a fixed text, an error's own text followed by the text of each of its sources, or the state of
an entry that a check refused, read from `fs::symlink_metadata` alone: `a directory, mode 0750, user 1000`,
`a file, mode 0640, user 1000, 2 names`, `a link`, `another kind of entry`, or the read's own error. The line
is lower case where its text is the service's own and ends with no full stop, as the landed
`tod serve: another process holds the root` stands; that line keeps its bytes for a held lock of `var/tod`.

The cause travels as a value, `health::Refusal`, which holds the reason and the text. The set-up answers it
through `setup::set_up_named`; `setup::set_up` keeps its signature and answers the refusal's reason, so
`tod load concurrent` and the drills, which run the set-up too, print nothing of it. Two functions print: the
arm of `wire::wire` that writes `unhealthy` prints the refusal's line behind that write, whatever the write
answered, and the entry prints the line of each of its own ends. A start that is admitted and a pass of the
loop run the same calls as before; each text is built on a refusal alone.

The lines, with the root `/r`, behind `tod serve: `:

| Refusal | Line |
|---|---|
| the root does not resolve | `root: /r: <the error>` |
| `var` or `var/tod` cannot be made or is refused (in the wiring, and again in the set-up with the word `stores`) | `root: /r/var: a directory, mode 0750, user 1000: permission denied` |
| the service's lock's call failed | `root: /r/var/tod: <the kind>` |
| the write of `starting`, or the settled write | `root: /r/var/tod/health.json: <the error>` |
| `var/tod/client` cannot be made | `listener: /r/var/tod/client: <the error>` |
| a reference is absent, or the reader did not read it | `listener: the key reference: absent`; `listener: the chain reference: <the reader's fault word>`; `gate: the anchor reference: <the reader's fault word>` |
| the anchor's bundle, the listener's making or its bind | `gate: the trust anchor: <the error>`; `listener: 127.0.0.1:8443: Bind(AddrInUse)` |
| the random device | `stores: <the device's path>: <the error>` |
| the spool's directory, its shared lock, the producer's handle, the spool's open | `spool: /r/var/tod/data/spool: <the error>` |
| the registration's reads | `stores: /r/var/tod/data/records: the store holds another count of source cursors than one`; `stores: /r/var/tod/data/records: the cursor of intake or its scope does not read as a root scope`; `stores: /r/var/tod/data/records: the registration names another compartment, grant or publish set`; `stores: /r/var/tod/data/blobs: the blob of no bytes does not read back: <the error>` |
| the spool's last position | `spool: /r/var/tod/data/spool: <the error>`; `spool: /r/var/tod/data/spool: the stored cursor <n> stands past the last position <m>` |
| the mask | `stores: the process's mask: 0277`; `stores: the process's mask: unreadable` |
| the file system | `stores: /r/var/tod: file system tmpfs`; `spool: /r/var/tod/data/spool: file system unreadable` |
| the sync of `var/tod` at each start, and its listing | `stores: /r/var/tod: <the error>` |
| `data` or one of the parts | `stores: /r/var/tod/data/records/store.db: a file, mode 0640, user 1000, 1 name`; `spool: /r/var/tod/data/spool/spool.db: a file, mode 0400, user 1000, 1 name`; `stores: /r/var/tod/data: a link`; `sink: /r/var/tod/data/sink.jsonl: <the error, or the file's state>` |
| a compartment file | `stores: /r/var/tod/data/blobs/<32 hex>.db: a link` |
| a step of the first start's build (the staging directory, the sink, the stores, the spool, the registration, the rename) | `<word>: <the staging directory or the call's path>: <the error>`, for example `stores: /r/var/tod/setup-<32 hex>: the record store's adapter refused the store: create the store file failed: full error, code 28` |
| an engine file beside a closed store | `stores: /r/var/tod/setup-<32 hex>/records/store.db-wal: an engine file beside a closed store` |
| the stores' open, the blob root's handle | `stores: /r/var/tod/data: the record store's adapter refused the store: read the store file's metadata failed: I/O error, code 13`; `stores: /r/var/tod/data/blobs: <the fault>` |
| the worker is not built | `stores: /r/var/tod/data/records: the worker was not built: <the error>` |
| the listener's workers, the start line's thread | `listener: 127.0.0.1:8443: <the error>` |
| the start line was not flushed | `root: standard output: the start line was not written inside 100 ms` |
| a fault ends the loop | `stores: /r/var/tod/data/records: commit failed: full error, code 13` (the fault's own text); `stores: /r/var/tod/data/blobs: <the fault>`; `stores: /r/var/tod/data/spool: the spool's handle is dead` |

The service reads no access control list: an entry of one shows in the group bits of the mode, which the line
prints. No line holds a payload byte, a key or a byte of a request; the reference reader's fault is a category
alone, and an error of the listener prints its category and, for a bind, the kind of the system's error.

A start that the data directory's lease refuses prints `tod serve: stores: /r/var/tod/data: another process
holds the lease`, built from the lock's answer alone with no read of `data`; a lock call that failed prints its
kind in the place of the last field. The staging directory's held lock prints `another process holds its lock`.
A start beside leftovers at their bound prints `tod serve: stores: /r/var/tod: 8 entries beside data, at the
bound of 8`, with the count that `Layout::leftovers` answered.

The health file keeps its eight members and its six reason words. The lease and the leftovers keep the reason
`stores`: both refuse the opening of the stores under `var/tod`, a deployment's read of the health file
already takes `stores` for them, and a new word would change the closed list of D14 that the deployment's
reads judge. The line names which of the two met the start.

Under a limit of 8 to 28 open files a start meets "too many open files" (error 24) at the first call that
needs a descriptor it cannot get. Each such end is one of the refusals above and prints its line: the system's
error where the call hands one on, and the fixed text where the call hands on a category alone (`unreadable`
for the host's reads of the mask and of the file system, the reader's fault word for a reference, the kind for
the bind, the fixed text for the registration's first three reads). With `stores`: the random device, the
host's reads of the mask and of the file system, the sync and the listing of `var/tod`, the read of the run's
user, the stores' open, the blob root's handle and the registration's reads. With `spool`: the spool's open in
the set-up, and the open and the shared lock of the spool's directory and the producer's handle. With
`listener`: the making of `var/tod/client`, the reads of the key and of the chain reference, and the bind. With
`sink` or `gate`: the sink's pin and its open, and the read of the anchor reference. At status 1 behind
`starting`: a write of `unhealthy` that fails behind a refusal, where the wiring prints the refusal's line
whatever its write answered, and a settled write that fails, where the entry prints
`tod serve: root: /r/var/tod/health.json: <the error>` as a failed write of `starting` does.

`tod status` on a data directory that is absent, whose path is the `data` of a layout (`Layout::new` over the
path's third ancestor gives the same `data()`), counts through `Layout::leftovers` and at the bound prints
`tod status: the stores did not open: /r/var/tod: 8 entries beside data, at the bound of 8` in the place of the
fixed line, at status 1 with an empty standard output. Under the bound, and for every other state and every
other word, the binary prints the fixed line as before.

Paths print by `Path::display`, as `tod drill: <directory> was not removed` prints one; a root whose name holds
a line end breaks the one line. The first start's build keeps the error of each of its steps, so a first start
over a full volume names the store's own error.

This entry ends, narrows or adds to these sentences of landed entries, each of which keeps its bytes:

- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`: "so through the entry such a start
  writes no health file, prints no line and answers status 1". The words "prints no line" end: such a start
  prints the line `tod serve: root: <the directory>: <its state>: <the error>`.
- `305-a-root-has-one-owning-process.md`: "An error of that lock that is no held lock ends the start as a
  failed making of `var/tod` ends it: status 1, no line, no health file." and "each start there ends at status 1
  with no line and no write of the health file." The words "no line" end in both: the first prints
  `tod serve: root: /r/var/tod: <the kind>`, and each start of the second prints the line of its refusal.
- `305-a-root-has-one-owning-process.md`: "reads as the refused open it was: `tod <word>: the stores did not
  open`, status 1" and "A root whose lease cannot be taken for another reason reads as "the stores did not
  open" at exit 1." Both are narrowed for `status` on an absent data directory beside leftovers at their bound,
  where the clause above follows the head.
- `71-the-command-line-its-exit-statuses-and-its-lines.md`: "with one line on standard error that names the
  command and a fixed reason" and "the line holds no path, payload byte or engine text". Both are narrowed for
  the same one state, whose line names `var/tod` and a count.
- `216-the-service-s-entry-is-library-code-of-the-package-tod.md`: "1 for a start that ends `unhealthy` or a
  write of the health file that fails; otherwise the status of the loop, which returns 1 where a store names a
  fault". It stays true; this entry adds that each such end prints one line.

The closed table of a start's states (SV-27 of the specification's catalog) keeps its rows; each row that ends
at status 1 gains its line by this entry.
