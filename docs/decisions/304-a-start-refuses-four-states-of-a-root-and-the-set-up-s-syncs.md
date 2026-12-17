# A start refuses four states of a root, and the set-up's syncs run through one seam
Area: Service

`Layout::make` reads `var` and then `var/tod` where they stand, with no link followed, through `make_owned_dir`
of `crates/tod/src/stores.rs`. A directory that does not stand is made at mode 0700, and one of the run's user
that lacks an owner bit and holds no bit for a group or for others takes mode 0700, as before. A directory that
stands with any bit of 0077 is refused as one of another user is: no mode changes and nothing is made, and `var`
is read first, so a refused `var` leaves no `var/tod`. Two things change for a directory that stands: a read or
search bit for a group or for others, which was kept, is refused, and a mode with such a bit and no owner bit, as
0055, which took mode 0700, is refused with its mode kept. The wiring runs `Layout::make` ahead of the health
file's first write, so through the entry such a start writes no health file, prints no line and answers status
1, as a start whose `var/tod` cannot be made did already. That is one more row of the table of SV-27
(`a-start-settles-in-one-of-these-states`) of the property catalog of issue 209's specification: a `var` or a
`var/tod` with a bit for a group or for others, status 1
and no health write. A health file that stands from an earlier process keeps its inode and its bytes, and the
start's status tells the two starts apart. A direct call of the set-up answers `stores`. The health file's writer
runs the same function ahead of each later write, so a directory widened under a running service fails that
service's next write: a failed write of the status that a start whose parts open settles on ends the start at
status 1 with the file at `starting`, and a
failed write of `unhealthy` at the service's end leaves the file as it stood. No case widens a directory under a
running service. The deployment starts the service on a root whose `var` and `var/tod` do not stand or stand at
mode 0700, which is one more row of what the repository's side assumes of the deployment, the list of issue 209's
specification that this entry extends.

The order of a start: in the wiring, the state directories and then `starting`; in the set-up, first the mask,
then `Layout::make` again, then on a root with no `data` the file system of `var/tod`, ahead of the count of
leftovers and the build; then, in the open that every start runs and behind its sync of `var/tod`, the file
system of `data` and of `records/`, `blobs/` and `spool/`, the checks of the seven parts, the spool's checks of
its main file's write bit and of its index, the compartment files, and the adapters' opens. Through the entry a
start under a refused mask leaves `var`, `var/tod` and a health file that reads `unhealthy` with `stores`; a
direct call of the set-up under it returns before `Layout::make`: it creates no `var` and leaves an existing
`var` unchanged. Issue 304 placed the compartment files ahead of the spool's
two checks. Three landed cases of `crates/tod/tests/serve_parts.rs`, the cases
`a_spool_index_that_is_a_directory_is_refused_ahead_of_every_open` and the two of a link and of a named pipe
beside it, hold that a refusal of the spool's index opens no entry of `data`, and the listing of `blobs/` is such
an open, so the compartment files stand behind the spool's two checks and ahead of every adapter's open. The case
of a link at a compartment's name holds that place by watching the adapters' files.

`tod::serve::host::file_system` reads the type of the file system that holds a directory from the process's own
mount table, `/proc/self/mountinfo`: it reads the directory's metadata with no link followed and admits a directory
alone, so a link at the name reads as unreadable; it splits the metadata's device
into its major and minor numbers by the system's encoding, and judges the lines whose third field is that
`major:minor`. The type is the first field behind the first ` - ` of such a line. No line of the device, a line
of it with no separator or no type, and two lines of it with two types answer that the type cannot be read; two
lines of one type, as a bind mount gives, answer that type; a line of another device is not judged, since it
cannot admit a root. The set-up admits exactly `xfs` and refuses every other type and an unreadable one. It
judges `data`, `records/`, `blobs/` and `spool/` on every start, since each can be a mount of its own, and on a
first start `var/tod`, where the staging directory is made and renamed, so the built data directory stands on
the judged file system; a first start asks five times and a later start four. The set-up judges directories, and
the deployment mounts no file system over a single file under `data`, which is one more row of what the
repository's side assumes of the deployment. The reason is `stores`, and
`spool` for `spool/`. The ground of the condition: a fault run outside this repository failed one sync of a
store's main file inside a checkpoint and then remounted, and acknowledged items were lost on ext4 and none on
XFS; the stores' entry on a checkpoint's lost write, `67-a-checkpoint-s-lost-write-can-lose-accepted-deliveries.md`,
is the home of that loss. The type is read at a start alone, so a file system mounted over `data`, `records/`,
`blobs/` or `spool/` under a running service is found at the next start, whose reopen reads the type of each of
the four. A start whose root stands outside the process's root directory is refused where no line of the table
names its device, and a line that names the device answers that device's type; a start that reads the table
while a mount changes can find no line, and is then refused once. A file system mounted over a judged directory
behind its read is found at the next start, and the deployment keeps the stores' mounts as they stand from
before the first read through the start, which is one more row of what the repository's side assumes of the
deployment. The table and the status file are read as bytes, and the parses decode the type and the mask's value
alone: the bytes of another device's line, of a line's path or of the process's name leave the answer as it
reads, and a type or a value that is invalid UTF-8 answers that it cannot be read. A file system
whose files' device is not the device of its mount table's line reads as unreadable and is refused.

`tod::serve::host::umask` reads the process's file mode creation mask from the `Umask:` line of
`/proc/self/status`, which the kernel prints from version 4.7 on: digits 0 to 7 alone, and any other text answers
that the mask cannot be read. It sets no mask: the system's call that reads the mask also sets it, for the whole
process and beside other threads. The set-up refuses a mask that holds any bit of 0700 and an unreadable one,
with `stores`; a mask that takes bits from the group or from others alone passes, since the adapters set their
own modes. The mask is read at a start alone. The record store's and the spool's engines create a log and an
index under the mask and set their modes afterwards, and the refusal keeps a start from running in the moment
where a kill leaves an engine file that its owner cannot read or write. Both reads hold on Linux alone: on another
system the two files do not stand, and the set-up refuses every root. Neither read uses a system call binding:
the workspace's one crate with such bindings is the child-process runner's, which the service does not reach, and
a read of the mount table and of the status file needs none.

`tod_blob_fs::is_compartment_file` names a compartment's file by the crate's own rule, 32 lowercase hexadecimal
digits and then `.db`, and stands beside `FsBlobStore::path`, which shares its ending. On every reopen the set-up
lists `data/blobs` and reads each entry that bears such a name, with no link followed: one that is no regular
file, and one that is owned by another user than the run's, end the start with `stores`, and so does a listing
that fails. The check reads the metadata of the names that `is_compartment_file` takes, and no case reads which
names reach that read. The check reads no mode and counts no names, and `private` of the set-up keeps its body and its
callers. A mode bit for a group or for others on a compartment's file is refused by the adapter at its lazy open,
as before. Every other entry of `blobs/`, the marker, an engine file beside a compartment's file and any other
name, is the adapter's to judge. A compartment's file that the service's own puts build behind the start is read
at the next start. The listing judges a name in the spelling that `FsBlobStore::path` writes, and the deployment
makes its XFS with case-sensitive names, the default of `mkfs.xfs`, which is one more row of what the
repository's side assumes of the deployment.

A second name of a compartment's file is read by no code of issue 304. The blob store's builder publishes a
compartment's file by a hard link from a private name and then removes that name, so a builder killed between
the two leaves a published file with two names, and a count of names at the set-up would refuse every later start
on that state until a person removed the name, against R6 of issue 209. `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`
places that rule: "which a count of names must admit; that rule stands with the adapters' own admission of a
standing file, in a later ticket of the stores". That later ticket is the blob store adapter's: it holds the
refusal of a second name of a compartment's file, the admission of the builder's own private name and the sweep of
leftovers, and it lands ahead of the deployment.

The two reads and the sync are one `Copy` value of three plain functions, `tod::serve::host::HostFns`, and
`HostFns::system` gives the host's own. The set-up takes it as its sixth parameter, `wire` takes it and hands it
on, and `tod::serve::Host` carries it as its field `fns`, beside the record store's clock, the loop's wait and the
stop points. A value of functions stands in the place of a variable that the built binary would read, since such
a variable would put a switch for a refusal into a deployed binary. A case passes functions that answer what the
case needs, so a test host on another file system runs every case of the service; the cases' helper of the
host's values answers `xfs` and the mask 0022. A case of another ticket that runs the set-up on the host's own
reads, as the load's cases do, reads the refusal on a host without XFS. No production code builds
`tod::serve::Host` before issue 223, which passes `HostFns::system`.

The set-up's three syncs of its own run through `HostFns::sync`, whose host form is `File::sync_all`: the sink's
file and then the staging directory, behind the sink's making and ahead of the stop point that follows it, so
ahead of the rename, each of which ends a failed start with `sink`; and `var/tod` at the head of the open, behind
the rename on a first start and ahead of every check and every open of the data directory on every start, which
ends a failed start with `stores`. No sync is added, moved or removed. The sync of `var/tod` inside the stores'
making, in `stores::create_on`, stays outside the seam. Its landed unit cases judge that the inner function syncs
the directory that holds the root, with the function it is handed, ahead of either store; which function
`create_on` hands in is read by no case. The sentence "This
increment claims nothing for a power cut" of `216-the-limits-of-the-service-and-its-loop.md` stands.

`tod load concurrent` runs this set-up over a private directory that it makes under `TMPDIR`, where that names an
absolute path, or under `/var/tmp`, and passes `HostFns::system` in its one call of the set-up; the functions of
the load keep their signatures. Where that directory stands on another file system than XFS, or the command runs
under a mask that takes a bit from the owner, the set-up makes no data directory and no staging directory, and the
load prints its line with empty figures and its error word at status 0. The drills of issues 221 and 222 pass
`HostFns::system` in their one call of the set-up as they land, and a drill on such a directory reads `invalid`.
The loads `burst`, `growth` and `recovery` run drivers that do not call the set-up and are not judged. The
deployment keeps `/var/tmp` on XFS, which is one more row of what the repository's side assumes of the deployment.

No check repairs what it finds: each reads, and none changes a mode, removes a name or moves a file. The name
`data` alone decides whether a start builds.

This entry ends four sentences of `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`. "a
directory of another user and a directory that a group or others can write are refused": a directory with any bit
for a group or for others is refused. "one with every owner bit keeps its mode": it keeps its mode where it holds
no bit for a group or for others. "The health file's writer runs `Layout::make` ahead of each write, and the
set-up runs it first": the set-up reads the mask first. "The blob store's compartment files are read by no such
check": their kind and their owner are read at every reopen, and that sentence's rule on a count of names stands.
It ends the list "the record store's clock, the loop's wait and the stop points" of
`216-the-service-s-entry-is-library-code-of-the-package-tod.md` as the list of the host's values, which gains the
host's functions. The layout entry's "under a umask that keeps the owner's read and write bits" stays true and is
narrowed: the service no longer starts under another mask.
