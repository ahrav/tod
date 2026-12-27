# One directory answers the sandbox and compute ports and closes each replay
Area: Ports

`UnitDirectory` of `tod-sandbox-unit` implements `Sandbox` and `Compute` over one directory. A sandbox judges an
instance against its own compute backend, so one value over one directory holds both, as `tod-host-os` holds the
clock and the entropy source.

**The directory is the authority.** The value keeps no copy of it. Two values over one directory therefore agree,
and a value opened after a restart answers `Duplicate` for each accepted id and lists each live instance. No name
under `instances/` or `jobs/` is removed or renamed, so a number and an id are issued once.

- Presence and absence are read from a listing of an opened directory. A lookup of one name answers `NotFound`
  both for an absent name and for a directory out of reach, and a probe has to tell the two apart. The cost is a
  listing of every instance or job at each call that names one, and of every instance at `provision`. `held` and a
  pass also list the directory of each instance ever recorded, and a pass that of each job ever recorded, so a pass
  over I instances and J jobs makes 2 + I + J listings. A pass also makes and removes one directory under
  `scratch/` for each unsent job. At this change no bench of the measure gate reaches the crate, so the gate holds
  no figure of this cost. The measured time of a pass over a stated count of instances and jobs is the reading that
  brings a removal or an index back.
- A name or a record out of its form answers `Unavailable`, and the error names it. The kernel reads an instance
  missing from `held` as lost, so a shorter list can cancel an open call whose job was not yet accepted. A record
  ends with a line end, so a cut one does not read.
- An entry of another kind is out of its form too: `instances/` and `jobs/` hold directories, and an instance's and
  a job's directory hold regular files. Each file is opened with `O_NOFOLLOW` and `O_NONBLOCK` and its kind is read
  from the descriptor, so a link gives no byte of its target and a named pipe holds no call. A mark is made by an
  exclusive create, so `sent` and `release` write through no link. Linux on aarch64, arm, x86, x86_64 and riscv64 has
  the two flags in the code; on another target `open` answers `Unavailable` and makes no part.
- An instance's number is found by comparing the handle with `Instance::new(n)` for each listed `n`, since the
  core gives a handle no reader and no file of the core changes. Numbers start at 1. A job's file opens with that
  number in 8 bytes, and the one read of the file ends ahead of the command.
- `open` makes `instances/`, `jobs/` and `scratch/` with mode 0700, since a user who can write there can plant a
  result. It refuses a standing part that is a link or no directory, that another user owns, or that carries a group
  or other bit, and changes no mode. The caller makes the root. `open` fails where the root is absent and refuses it
  by the same rule ahead of making a part, since a user who can write the root can put another part in place.
- A put creates its directory with mode 0700, and each file and mark is created with mode 0600, so a part that is
  loosened later opens none of them. A standing file's mode is not judged, since an operator can write `ended` by
  hand.
- `open` makes the three parts in that order. A part that is absent beside a later one was therefore lost, and so was
  a `jobs/` that is absent beside an instance, since a number is issued only behind all three. `open` then answers
  `Unavailable` and makes no part, since an empty part would issue its numbers or accept its ids a second time. It
  reads `instances/` first and then looks for the last part first, so a second `open` that is still making them reads
  as no loss. A root that a kill left with the first part, or the first two, is completed, and an absent `scratch/`
  is made again, since no call reads a name there. A `create` apart from `open` would also tell a root that lost all
  three parts from a new one. Only the caller that makes the root knows which it is, and no caller stands yet, so the
  ticket that wires the adapter decides on it.

**A name lands complete or stays absent.** A directory is written under `scratch/` and renamed; `rename` fails over
a directory that holds a file, and each one put in place holds its `record` or its `job`. A `result` is linked,
since `rename` replaces a standing file. A step that fails because the name stands is a lost race: `Duplicate`, the
next number, or the standing line. Every other failure answers `Unavailable` and leaves the name free. A kill leaves
at most a name under `scratch/` that no call reads.

**A replay is accepted and answered closed.** `submit` accepts every command of version 1, as the port asks, and
starts nothing. `sweep(now)` gives each job the one result `not started: no command`, and returns its arrival at
every pass until `sent(job)` marks it. The arrival has the form that `InMemorySandbox::finish` gives, and a case
holds the two equal, so the form has two writers and one check. A standing line of up to 64 bytes is handed over as it
stands. A longer one fails the pass with an error that names its job, since handing over a part would change the line.
The pass does not judge the bytes of a shorter one. The specification has the host's code of #517 type `exited` and a
number alone and read every other line as no answer, so an empty line reads there as `not started: no command` does,
while a refusal would hold back every job's arrival. A kill between the caller's append and `sent` gives the same
delivery key again, which the kernel's intake drops while the event of that key stands. One thread of one process
calls `sweep` and `sent` over a directory; the other methods take any thread and any value.

**The clock is the caller's.** `sweep` ends an instance when the time it is handed reaches `until`. The kernel times
a tool wait on the record store's clock, and the same clock then ends the wait's instance.

Eight limits stand:

- The rules hold across a kill of the process. The adapter syncs nothing, so a loss of the host's unsynced writes
  can free an accepted id or an issued number again, or leave a file empty. An empty `record` of an instance with
  no `ended` mark fails `held` for every owner and every later pass, and no pass repairs it. The error names the
  instance's number, and an operator ends it with an empty file `ended` beside the record. A lost `ended` mark makes
  the instance live again until a caller releases it or a pass is handed a time that has reached its `until`. An
  empty `job` answers `Unavailable` on `log` and `Unknown` on `probe` for its id at every call; a pass still closes
  the job, and its directory stays as it is, since removing it would free the id. An empty `result` is handed over
  as it stands. A lost `sent` mark hands the job's arrival over again under the same delivery key. A job with `sent`
  and no `result` is passed over, since its arrival was stored.
- `submit` reads the instance, then the accepted ids, and then puts the job in place, under no lock, so a release
  or a pass behind the first read can leave an accepted job on an ended instance.
  `540-entry-288-s-cancel-can-race-a-first-submit-over-tod-sandbox.md` narrows a sentence of entry 288 by this
  limit and states what ends the narrowing.
- `held` lists the numbers and then reads each instance, so an instance provisioned behind the listing, or ended
  ahead of its own read, is absent from that answer. The kernel provisions a wait's instance before it commits the
  wait, so a read made for a stored wait lists that wait's instance while it is live.
- A pass puts each unsent job's result in place again and keeps the standing line, so one path serves both cases.
  A `scratch/` that cannot be written therefore fails the pass also where every result stands.
- A result's delivery key is its job's id, in the source where a sender's keys also stand. A sender's delivery
  under that key ahead of the result makes the intake drop the result, and the wait times out or is cancelled. An
  id holds 80 random bits; beyond that, the limit rests on host code that keeps the id from a sender until the
  result's arrival is appended.
- The checks of the root and the parts hold at `open`, and each later check reads a name as it stands at that call.
  A process of the service's own user, or one that can write a directory above the root, can put another name in
  place behind a check. The caller keeps what stands above the root from other users, and leaves the root's mode.
- `open` sees the loss of `instances/` or of `jobs/` by a later part that stands, and that of `jobs/` also by an
  issued instance. A root that lost all three parts reads as a first `open` that a kill cut, and is completed. So
  does a root with no issued instance that lost `jobs/` and `scratch/` together. A later part that is a link with
  no target counts as standing, so `open` refuses the loss beside it. An operator who removes that link behind the
  refusal can reach either of the two states, so the rule holds the root up to that act. A loss of the host's
  unsynced writes that keeps a later part alone is refused, and an operator then decides on the root.
- A failed step leaves the name free on a local file system. Over a network file system a `rename`, a `link` or an
  exclusive create that answers an error can have applied, and `Unavailable` is then false. So the caller gives a
  root whose three parts stand on one local file system that holds hard links, and `open` does not check it. A device
  error at a `rename` stands outside the rule on every file system.
