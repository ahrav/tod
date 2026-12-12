# The file destination holds one line for each key
Area: File destination

`tod-destination-file` holds `FileDestination`, a destination over a file it is given: `open(path)` takes an
existing regular file for reading and appending, and creates, truncates and changes nothing. It reads the type
from the opened file, so a device or another file that is no regular file is refused and a link to a regular
file opens; a directory already fails the open for appending. It reads no environment variable and checks no mode bits, since a grader makes the file under
its own umask. An absent path or a refused type is an `OpenError`, the crate's own `#[non_exhaustive]` type with
`Display` and `Error`, whose source is the cause. The type has no `Clone`; a second handle is a second `open`, and
every handle opened over one file reaches one destination store.

One held write is one complete line of ASCII with no space, then one line end:
`{"key":"<K>","destination":"<D>","payload":"<P>","payload_hash":"<H>","receipt":"line-<n>"}`. `<K>` is the
operation id and `<H>` the payload hash, each as 64 lowercase hex digits; `<D>` and `<P>` are the lowercase hex
of the destination text's bytes and of the payload; `<n>` is the line's ordinal from 1. The adapter writes the
line by hand and links no JSON crate.

`deliver` takes the handle's mutex and, inside it, the file's exclusive lock. Under the lock it reads the whole
file and matches on `key` alone among the complete lines: a held key returns the first line's receipt and appends
nothing, whatever task or bytes the call carries. An absent key appends its line and syncs the file's data before
the receipt returns. A line's receipt is its ordinal, so a found line's receipt comes from its place in the file.
A call that finds its key's line syncs the file before the receipt returns, which covers a line whose appender
stopped between its write and its sync. That sync shows nothing for data whose own sync failed: after a failed
sync a later sync can succeed while the failed data never reached stable storage, so a file whose sync once
failed is outside the contract, and the call whose sync failed answered `OutcomeUnknown` (its append) or
`Unavailable` (a found line). `lookup` takes the mutex and then the shared lock. The handle keeps no key of its
own, so a line that another handle or another process appended is found. The mutex comes first because the file
lock gives no exclusion among the users of one open file, and the standard library leaves a second lock taken
through an open file that already holds one unspecified. A call waits for the file lock with no bound. The
guarantees assume a local filesystem whose data sync reaches stable storage and whose file lock excludes across
open files; the durability of the file's name is the file's maker's.

A failure before the append starts (the lock, the read, the sync of a found line, the release after a found line)
is `Unavailable`; a failure of the append or of its sync is `OutcomeUnknown`, also where no byte reached the file,
since a failed write gives no proof that none did. Once a line is appended and synced, its receipt returns
whatever the lock's release answers. The adapter never answers `Refused`, and a failed `lookup` is `Unavailable`.
This classification is checked by reading the code: a test of it needs an I/O seam inside the adapter larger than
the code it tests.

A file whose last byte is no line end, or that holds a line of another form, is outside the contract. A partial
last line holds no write. A key on a complete line keeps its receipt; a `deliver` of any other key answers
`Unavailable` and appends nothing, so an append that failed part way leaves no second line for any key; a
`lookup` whose key opens the partial line, or whose key field the partial line stops inside, answers
`Unavailable`, since that write's outcome is unknown and can be the call's own, and a `lookup` of another key
answers from the complete lines. A torn-tail repair and the refusal of a foreign line
wait for the first process kill at a destination.

The crate's own cases stand under `conformance::destination::`. They run `conformance` and `conformance_shared`
over two handles from two `open` calls, on a fresh file and again after both are dropped and the file is opened
anew, with an `observe` that parses each line with `serde_json`, rebuilds the line from its five fields in their
order and compares it with the line's bytes, checks its ordinal and its payload hash, and decodes its hex. Further
cases pin the bytes of one line, show `open` failing on an absent path with no file made and refusing a directory
and a device, show that the lines of a file stand across `open` and that a held key appends nothing, and show the
answers over a partial last line with the file's bytes unchanged. One case holds the lock through a third open of
the file, as another process would: under a shared lock a `lookup` answers and a `deliver` is still waiting after
a wait window, and under an exclusive lock a `deliver` and a `lookup` on a second handle are still waiting, then
the `deliver` finds the line appended by hand under that lock and appends none of its own. A wait window shows a
waiting call only where the call reached the file lock inside it, so the case fails an adapter with no file lock
whenever its call runs inside the window, and a correct adapter passes on every schedule; the racing rounds of
`conformance_shared` fail such an adapter by chance.
Each case makes its file in a new directory under the target's temporary directory and removes both by name.
