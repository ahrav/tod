# The layout under var/tod and a set-up that one rename completes
Area: Service

Every path the service writes stands under `var/tod` of the root: `var/tod/health.json`, a file of mode 0600, its
temporary name `var/tod/health.json.new`, and `var/tod/data/`, a directory of mode 0700 that holds `records/`,
`blobs/`, `spool/` and `sink.jsonl`. `Layout::new` resolves the root to an absolute path once and returns an I/O
error if it cannot. Later changes to the working directory leave every path in the layout unchanged.
`Layout::make` makes `var` and then `var/tod` one at a time, each spelled as an absolute path from
the working directory without following a link, each with mode 0700 where it is absent, and reads each with no
link followed: a link, an entry that is no directory, a directory of another user and a directory that a group or
others can write are refused, so a link at `var` that moves the tree elsewhere is refused too. A directory of the
run's user that lacks an owner bit, as a start cut between a create and its change of mode under an owner-masking
umask leaves it, takes mode 0700 behind the check of the directories above it; one with every owner bit keeps its
mode. The health file's writer runs `Layout::make` ahead of each write, and the set-up runs it first. The root and
each directory above it stay the caller's duty, as the wiring of the two stores states. The directory entries
that name `var` in the root and `var/tod` in `var` are not synced, since this increment claims nothing for a power
cut; every start syncs `var/tod` itself, which holds the entry `data`.

Each write of the health file removes a stale file at the temporary name, then makes the name by a create that
fails where the name exists, sets mode 0600 through the new file's handle, writes the line whole with no sync and
renames it over `health.json`. So the new file takes mode 0600 whatever a stale file or the umask held, and an
entry that appears at the name between the removal and the create fails the write instead of being followed; the
next write removes it. The line is written by hand, with the region between quotes and no escape: the parse holds
the region to 1 to 32 lowercase letters, digits and hyphens, so the line stays one JSON object, and a wider form
of the region needs an escape in the line. The statuses of one start follow one order: `starting` first, then
`healthy` or `unhealthy`, and after `unhealthy` only `unhealthy` with another reason; a status out of that order
is refused before any file is touched, and a repeated status and reason writes nothing.

The name `data` alone decides what a start does. Where `data` is not found, the start builds: a staging
directory `var/tod/setup-<32 hexadecimal digits of one entropy draw>` by a create that fails on an existing name,
with mode 0700 restored where the umask took an owner bit; the sink, an empty file made with create-new, set to
mode 0600 through its handle and synced with its directory; the two stores and the spool, whose creation time is
the record store clock's reading; the registration; a drop of every handle; a read of the staging directory's
`records/`, `spool/` and `blobs/`, where an engine file (a name ending in `-wal`, `-shm` or `-journal`) left
beside a closed store ends the build with `spool` for the spool and `stores` for the two stores, and leaves the
staging directory as it stands; and the rename of the staging directory to `data`.

Every start then syncs `var/tod` and opens `data`. Ahead of any adapter's open it reads, with no link followed,
`data`, `records/`, `blobs/` and `spool/`, each a directory with every owner bit, owned by the run's user, with
no bit for a group or others, and `sink.jsonl`, the record store's main file `records/store.db` and the spool's
main file `spool/spool.db`, each a regular file with one name, owned by the run's user, with no bit for a group
or others; and it requires the owner's write bit on the spool's main file, since the engine opens a file without
it for reading alone. So a main file of the record store or of the spool that has a second hard link, under
`var/tod` or outside it, is refused before its engine opens it; each main file is named by its adapter's
`FILE_NAME`. With the same kind of read it takes the entry at the name of the spool's index, the main file's name
with the engine's suffix `-shm`: an entry there that is no regular file answers `spool`, and an absent entry and
a regular file pass. The spool's own open leaves an index of another kind to its engine
(`183-the-spool-s-open-refuses-a-log-or-an-index-with-a-second-har.md`). At this ticket's head the engine's open
of a named pipe of mode 0400 at that name waits for a writer of the pipe, so the start stays at `starting`, and a
spool with a directory at that name opens; the service's read refuses both ahead of that open.
The blob store's compartment files are read by no such check: the adapter opens a compartment's file
at the first put or get that names it, so a read at the start covers only the files that stand then, and a
builder killed between its link and its removal leaves a private name that is a second link to a published file
(`38-building-a-compartment-s-file-its-sync-points-and-the-hard-l.md`), which a count of names must admit; that
rule stands with the adapters' own admission of a standing file, in a later ticket of the stores. A refusal
answers `stores` for `data` and the two stores, `spool` for the spool and `sink` for the sink. It then opens the
two stores through `stores::open_on` with the record store's clock and refuses a blob store whose root handle did
not open (`FsBlobStore::root_fault`), since the adapter answers that fault at the first put alone; the spool with
`IntakeSpool::open`; and the sink with the file destination's `open` as it stands. A standing `data` is opened in
place and never rebuilt.

A leftover is an entry of `var/tod` other than `data`, `health.json` and `health.json.new`. Leftovers are counted
only where `data` is not found. With 8 or more, the set-up builds nothing and answers `stores`. No start opens or
removes a leftover, so the eighth cut or failed set-up strands the root until a person removes one (R6 of issue
#209). No listener has opened before the rename, so a leftover holds no acknowledged event.

At this pull request's head `set_up` answers a reason and writes no health file; the stacked second pull request
of issue 216 adds the entry, which writes `unhealthy` with that reason, ends the start at status 1, and passes the
empty publish set.

The registration runs once, inside the build. It stores the blob of no bytes in the compartment of the new scope,
then commits that scope and the cursor of the source `intake` in one commit, each expected absent. The scope's id
is minted from the host's clock and entropy, its compartment is the id's own, its authority reads that
compartment and publishes to the set the set-up is given, and its budget is the smallest cap the record admits.
An id equal to the store's own scope id, which the id clock's last millisecond and a draw whose low 80 bits are
all set would mint, ends the build with `stores` before the put. The store's own scope row stays the operator's:
`pause` and `resume` are its writers, and the registration never writes that key. This answers #196's question
of where the first deployment's host stores the blob of no bytes: in the compartment of the scope of `intake`,
inside the build.

Two limits stand. The record store's engine and the spool's engine create a log and its index under the process's
umask and set their modes afterwards, so R6's recovery after a kill holds under a umask that keeps the owner's
read and write bits, the limit `38-two-named-limits-of-the-owner-only-modes.md` states for the record store: a log
or index that a kill left in the masked moment is refused at the next open until its mode is repaired. The checks
on a reopen read the names as they stand at the read, so they hold for a namespace that the run's user alone
changes while the handles live.
