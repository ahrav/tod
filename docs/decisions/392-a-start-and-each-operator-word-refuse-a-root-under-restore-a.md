# A start and each operator word refuse a root under restore, and a start builds only among its own entries
Area: Service

The entry `restoring` is the name `var/tod/restoring`, of any kind: a file, a directory or a link, whatever it
holds. The put-back, the procedure of the deployment's runbook that lays a copy of a root into a stopped root's
place, lays the entry as its first act and takes it away as its last, by hand until a word of the binary does both.
The put-back is no code of this repository.

`setup::restoring(data)` takes a data directory, resolves it as the stores' functions resolve a root
(`stores::resolve`), and reads the entry `restoring` of the directory above it with one `fs::symlink_metadata`,
through `stores::stands`. The directory above is the resolved path without its last name. Where the resolved path
ends in `..`, which `resolve` keeps, the function reads `<the path>/../restoring`, so that the name is read beside
the directory that the system opens for such a root. Where the path does not resolve or has no directory above it,
the function answers nothing, and the lease's open judges the root. A root that is a link is read beside the link,
and the stores' open refuses such a root. Where the name is not found the function answers nothing. Where an entry
stands it answers the refusal `stores: <the entry's path>: the mark of a root under restore`. Where the read fails
for another cause it answers the refusal with the error's own text as its last field, so a read that cannot tell
refuses. The function opens nothing and lists nothing. It and the methods `stores::Lock::holds` and
`stores::Lock::stands` are the public items of this decision, since the binary calls the function and `stands`,
and `stands` reads `holds`; the constants `layout::RESTORING` and `layout::STAGING`, which
supplies the prefix of a staging name, and the function `Layout::foreign` are visible inside the crate.

**The start.** In `setup::set_up_named`, behind the making of `var` and `var/tod` (`Layout::made`) and ahead of the
read of `data`'s kind, the set-up calls the function with the layout's `data` and returns its refusal. The read so
stands ahead of the lease's open of `data`, of the staging directory, of every open of a store, of the spool and of
the sink, and of the making of the client's home, with `data` standing and without. Ahead of it stand: in the
wiring, the making of `var` and `var/tod`, the service's lock on `var/tod`, the write of `starting` and the open of
the system's random device; in the set-up, the read of the mask and the second making of the two directories. The
making of the two directories makes nothing where the entry stands, since the entry stands inside them. Through the
wiring such a start writes `unhealthy` with `stores`, prints
`tod serve: stores: <root>/var/tod/restoring: the mark of a root under restore` and ends at status 1, by the arm
that `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md` gave a refused set-up. `tod load
concurrent` and the drills run the set-up on a root of their own making and pass the same read.

**The words.** `leased` of `crates/tod/src/main.rs` calls the same function with the word's root as its first
statement, ahead of the lease's open of the root, and answers the failed open where the function answers a
refusal. Each of `tod status`, `tod pause`, `tod resume` and `tod cancel` exits at status 1 with nothing on
standard output and opens no store. The error line is `tod <word>: the stores did not open`. For an absent
service `data` directory, `tod status` appends the count clause described under "The bound of 8" when that
count reaches 8; `restoring` itself counts as one entry. Behind
`stores::lock` and ahead of `stores::open`, `leased` calls the same function a second time and answers the same
way, so a word that read no entry ahead of its lease and finds the entry behind it drops the lease and opens no
store. A word whose lease stands at the laying holds an open of the root, the directory `data` itself, until it
ends; a put-back's read of the processes that hold a file of the root counts it where that read counts an open of
the directory itself. A word whose root is no data directory of a service reads the same name beside
that root. The four words are the one place that needs the call: `tod load concurrent` and the drills reach the
stores through the set-up alone; `tod load burst`,
`growth` and `recovery` create their stores in a scratch directory of their own making; and the drill's holder opens
a directory from its command line only where the drill's marker file stands in it.

**A new root only among a start's own entries.** `Layout::foreign` lists `var/tod` and answers the first name, in
byte order, that is none of `data`, `health.json`, `health.json.new` and `client` and is no staging name. A staging
name is the name that the first start's build gives its staging directory: `setup-` and 32 lowercase hexadecimal
digits. In the set-up's arm of a `data` that is not found, behind the file system's check of `var/tod` and ahead of
the count of leftovers, a name so answered ends the set-up with the refusal
`stores: <var/tod>/<the name>: an entry that no start makes, beside an absent data`, and nothing is built. A listing
that fails ends it as the count's listing does. The list is every entry that a start itself makes in `var/tod`:

- `health.json` and its temporary name `health.json.new`: the wiring writes `starting` ahead of the set-up, and each
  write of the health file goes through the temporary name;
- a staging name: the first start's build makes the directory, and a build that a kill cut or that failed leaves it;
- `client`, the home of the platform's client: a start makes it behind the set-up, so it stands beside an absent
  `data` only where `data` was moved away later, as in a put-back;
- `data` itself, by the build's rename.

The service's lock and the lease are locks on directories and make no entry, and the stores, the spool and the sink
are made inside the staging directory. The rule judges names and no kinds: what stands at a kept name is judged
where a start uses it. The function opens no entry and keeps no descriptor of `var/tod` behind its listing.

**The bound of 8.** The bound of 8 leftovers stays, with `Layout::leftovers`, `Layout::crowded` and the line of
`367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`. Under this rule every entry that the set-up
counts bears a staging name, so the bound holds the staging directories that failed first starts leave on a volume,
each with a set of stores, where a unit starts the service again every few seconds: a start beside 7 builds, and a
start beside 8 ends `unhealthy` with `stores`. `tod status` on an absent data directory reads the count alone:
beside 8 or more entries of any name it prints the clause for leftovers at their bound, and below 8 the fixed line.
Both refusals of a start are the row of a failed set-up in the catalog's closed table of a start's states, SV-27:
`unhealthy` with `stores`, status 1.

**Reasons.** The read stands in the set-up, behind the making of the two directories. A read in the wiring would
stand ahead of the health file and reach no load and no drill. Behind the making, the read is of a directory that
the run's user owns with no bit for others, and every refusal of `var` and `var/tod` keeps its line. The rule is a
list of names, read exactly. Judging kinds would add a read for each entry and guard nothing that a later step of
the start does not judge, and the prefix `setup-` alone would let an entry that no start made pass as a leftover.

**Limits.**

- A put-back that lays no entry is not seen by a start that finds `data` standing.
- The entry is laid and taken away by hand until a word of the binary does both.
- A word started ahead of the entry's laying is outside it, which is why the put-back reads the processes that hold
  a file of the root behind the laying. Such a word whose second read finds the entry refuses there, behind its
  lease, which it drops, and ahead of any open of a store. A word whose lease stands at the laying holds an open of
  the directory `data` itself, which may be its one descriptor under the root, so the put-back's read counts it only
  where that read counts an open of the directory itself.
- A word compares its lease with its root behind the second read and ahead of `stores::open`, by
  `stores::Lock::stands`, which answers yes exactly where `stores::Lock::holds` answers yes. `holds` answers
  whether the root, resolved as `stores::lock` resolves it, names the
  directory that the lease's own descriptor holds, by device and inode. Where it answers no or its read fails, the
  word drops the lease, opens no store and ends as described under "The words". A word that holds the retired
  directory and makes its second read after the put-back has exchanged `data` and removed the entry still refuses:
  `data` names the laid copy. A start that finds `data` standing makes the same check behind
  its lease and ahead of `open`, which reads the root's parts and opens the stores, and refuses with
  `tod serve: stores: <root>/var/tod/data: a directory other than the one the lease holds`, or with the error's own
  text as the last field where a read fails, and ends `unhealthy` with `stores` at status 1. A replacement of `data`
  by a directory of the same device and inode cannot be told from the directory the lease holds. A replacement
  behind the check and ahead of the open goes unseen, as `305-a-root-has-one-owning-process.md` states for a `data`
  replaced between the lease and the open. Until the word or the start drops its lease, a put-back that reads the
  holders still sees it: on the retired directory where the check refused, and on the directory that `data` names
  where the check passed.
- A start through the wiring reads the entry once, ahead of its lease. From the service's lock, which the wiring
  takes ahead of that read, until the lease, the start holds an open of `var/tod` itself and no open of `data`, so a
  put-back's read of the holders counts a start begun ahead of the laying only where that read counts an open of
  `var/tod` itself; a word, by its lease, needs the read to count an open of `data` itself. `tod load concurrent`
  and the drills run the set-up on roots of their own making.
- A word whose root is a directory named `restoring`, or a path that the system opens as one, reads the root itself
  as the entry and refuses, and so does a word on any other root in the directory that holds it. The data directory
  of a service is named `data`, so a start can meet the sibling marker but cannot mistake `data` itself for it.
- The loads and the drills get no call of their own.
- A start beside the entry still takes the service's lock, writes the health file in `var/tod` and gives `var` and
  `var/tod` an owner bit that they lack.
- The cases of this decision plant each state, so none cuts a running put-back.
- The entry that a start names beside an absent `data` prints by `Path::display`, as a root prints by
  `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: a name that holds a line end breaks the one
  line, and a name that is no UTF-8 prints with each invalid byte sequence replaced.
- A word reads the entry in the directory above its root, which no step of the word judges, so an entry
  `restoring` that another user lays there, in a directory that user can write, refuses the four words on that root.

**Narrowed sentences.** This decision narrows these sentences, each quoted with its file:

- `216-the-layout-under-var-tod-and-a-set-up-that-one-rename-comple.md`: "The name `data` alone decides what a start
  does." (the entry `restoring` decides ahead of it); the opening of "Where `data` is not found, the start builds: a
  staging directory" (it builds where `var/tod` holds a start's own entries alone); and "A leftover is an entry of
  `var/tod` other than `data`, `health.json` and `health.json.new`." (as widened by `client`: a leftover bears a
  staging name, and any other entry outside the four names ends the start).
- `304-a-start-refuses-four-states-of-a-root-and-the-set-up-s-syncs.md`: "The name `data` alone decides whether a
  start builds." (narrowed as above), and its sentence on the order of a start, "then `Layout::make` again, then on
  a root with no `data` the file system of `var/tod`, ahead of the count of leftovers and the build" (the read of the
  entry stands behind `Layout::make`, and the judgment of the names between the file system's check and the count).
- `305-a-root-has-one-owning-process.md`: "a missing name builds", in both places where it stands (narrowed as
  above); "Behind the parse and ahead of the open of the stores, `main` takes the lease on the command's `<root>`,
  the directory it is given and no directory above it." (ahead of the lease a word reads one name of the directory
  above its root); and "On a root whose lease is free each command runs as before", with the same statement in its
  paragraph on the four commands, "Free: the command runs as before, and the lease drops behind the command's
  ports." (beside the entry each ends at status 1); and "The service's lock on `var/tod` decides first; the kind of
  `data`, read without following a link, decides next" (the entry `restoring` decides between the two).
- `367-a-refused-start-and-a-loop-s-fault-print-one-line-that-names.md`: its table of a start's lines gains the two
  lines of this decision, and "A start beside leftovers at their bound prints `tod serve: stores: /r/var/tod: 8
  entries beside data, at the bound of 8`, with the count that `Layout::leftovers` answered." holds for leftovers
  with staging names, since a name of another form ends the start ahead of the count.
- The specification's D10, in the body of #209, and the catalog's SV-05, "The name `data` alone decides: only "not
  found" builds", and SV-05's "A leftover is any entry of `var/tod` other than `data`, `health.json`, the health
  file's temporary name and, from PR4, the reader's home `client`.", by the same narrowing.
